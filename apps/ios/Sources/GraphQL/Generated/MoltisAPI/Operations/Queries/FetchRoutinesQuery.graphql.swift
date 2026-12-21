// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct FetchRoutinesQuery: GraphQLQuery {
    static let operationName: String = "FetchRoutines"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"query FetchRoutines { cron { __typename list { __typename id name enabled deleteAfterRun sessionTarget createdAtMs updatedAtMs } status { __typename running jobCount enabledCount nextRunAtMs } } mcp { __typename list { __typename name displayName enabled status transport toolCount } } }"#
      ))

    public init() {}

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.QueryRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("cron", Cron.self),
        .field("mcp", Mcp.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        FetchRoutinesQuery.Data.self
      ] }

      /// Cron job queries.
      var cron: Cron { __data["cron"] }
      /// MCP server queries.
      var mcp: Mcp { __data["mcp"] }

      /// Cron
      ///
      /// Parent Type: `CronQuery`
      nonisolated struct Cron: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.CronQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("list", [List].self),
          .field("status", Status.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchRoutinesQuery.Data.Cron.self
        ] }

        /// List all cron jobs.
        var list: [List] { __data["list"] }
        /// Get cron status.
        var status: Status { __data["status"] }

        /// Cron.List
        ///
        /// Parent Type: `CronJob`
        nonisolated struct List: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.CronJob }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("id", String?.self),
            .field("name", String?.self),
            .field("enabled", Bool?.self),
            .field("deleteAfterRun", Bool?.self),
            .field("sessionTarget", String?.self),
            .field("createdAtMs", Int?.self),
            .field("updatedAtMs", Int?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Cron.List.self
          ] }

          var id: String? { __data["id"] }
          var name: String? { __data["name"] }
          var enabled: Bool? { __data["enabled"] }
          var deleteAfterRun: Bool? { __data["deleteAfterRun"] }
          var sessionTarget: String? { __data["sessionTarget"] }
          var createdAtMs: Int? { __data["createdAtMs"] }
          var updatedAtMs: Int? { __data["updatedAtMs"] }
        }

        /// Cron.Status
        ///
        /// Parent Type: `CronStatus`
        nonisolated struct Status: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.CronStatus }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("running", Bool?.self),
            .field("jobCount", Int?.self),
            .field("enabledCount", Int?.self),
            .field("nextRunAtMs", Int?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Cron.Status.self
          ] }

          var running: Bool? { __data["running"] }
          var jobCount: Int? { __data["jobCount"] }
          var enabledCount: Int? { __data["enabledCount"] }
          var nextRunAtMs: Int? { __data["nextRunAtMs"] }
        }
      }

      /// Mcp
      ///
      /// Parent Type: `McpQuery`
      nonisolated struct Mcp: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.McpQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("list", [List].self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchRoutinesQuery.Data.Mcp.self
        ] }

        /// List MCP servers.
        var list: [List] { __data["list"] }

        /// Mcp.List
        ///
        /// Parent Type: `McpServer`
        nonisolated struct List: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.McpServer }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("name", String?.self),
            .field("displayName", String?.self),
            .field("enabled", Bool?.self),
            .field("status", String?.self),
            .field("transport", String?.self),
            .field("toolCount", Int?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Mcp.List.self
          ] }

          var name: String? { __data["name"] }
          var displayName: String? { __data["displayName"] }
          var enabled: Bool? { __data["enabled"] }
          var status: String? { __data["status"] }
          var transport: String? { __data["transport"] }
          var toolCount: Int? { __data["toolCount"] }
        }
      }
    }
  }

}