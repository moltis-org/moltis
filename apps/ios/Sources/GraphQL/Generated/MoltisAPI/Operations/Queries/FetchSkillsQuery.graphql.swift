// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct FetchSkillsQuery: GraphQLQuery {
    static let operationName: String = "FetchSkills"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"query FetchSkills { skills { __typename list { __typename name description eligible protected } } }"#
      ))

    public init() {}

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.QueryRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("skills", Skills.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        FetchSkillsQuery.Data.self
      ] }

      /// Skills queries.
      var skills: Skills { __data["skills"] }

      /// Skills
      ///
      /// Parent Type: `SkillsQuery`
      nonisolated struct Skills: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.SkillsQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("list", [List].self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchSkillsQuery.Data.Skills.self
        ] }

        /// List installed skills.
        var list: [List] { __data["list"] }

        /// Skills.List
        ///
        /// Parent Type: `SkillInfo`
        nonisolated struct List: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.SkillInfo }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("name", String?.self),
            .field("description", String?.self),
            .field("eligible", Bool?.self),
            .field("protected", Bool?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchSkillsQuery.Data.Skills.List.self
          ] }

          var name: String? { __data["name"] }
          var description: String? { __data["description"] }
          var eligible: Bool? { __data["eligible"] }
          var protected: Bool? { __data["protected"] }
        }
      }
    }
  }

}