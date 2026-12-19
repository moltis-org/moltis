// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct UpdateAgentSoulMutation: GraphQLMutation {
    static let operationName: String = "UpdateAgentSoul"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"mutation UpdateAgentSoul($soul: String!) { agents { __typename updateSoul(soul: $soul) { __typename ok } } }"#
      ))

    public var soul: String

    public init(soul: String) {
      self.soul = soul
    }

    @_spi(Unsafe) public var __variables: Variables? { ["soul": soul] }

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MutationRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("agents", Agents.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        UpdateAgentSoulMutation.Data.self
      ] }

      var agents: Agents { __data["agents"] }

      /// Agents
      ///
      /// Parent Type: `AgentMutation`
      nonisolated struct Agents: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.AgentMutation }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("updateSoul", UpdateSoul.self, arguments: ["soul": .variable("soul")]),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          UpdateAgentSoulMutation.Data.Agents.self
        ] }

        /// Update agent soul/personality.
        var updateSoul: UpdateSoul { __data["updateSoul"] }

        /// Agents.UpdateSoul
        ///
        /// Parent Type: `BoolResult`
        nonisolated struct UpdateSoul: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.BoolResult }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("ok", Bool.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            UpdateAgentSoulMutation.Data.Agents.UpdateSoul.self
          ] }

          var ok: Bool { __data["ok"] }
        }
      }
    }
  }

}